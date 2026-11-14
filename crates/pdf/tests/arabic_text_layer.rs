//! Digital PDFs with an Arabic text layer read right without OCR: synthetic PDFs from two kinds
//! of producer are decoded by pdfium (as the worker does) and each cell's text must be the
//! logical text that was printed.
//!
//! - "shapes" producer: a Type3 font whose ToUnicode maps every glyph to an Arabic presentation
//!   form (U+FE70–FEFF), glyphs written in visual order, lam-alef as one ligature glyph (old
//!   report writers and bank systems do this);
//! - "shaped" producer: krilla with Noto Naskh Arabic (real shaping, joined glyphs, ToUnicode to
//!   base letters, lam-alef as one glyph for two letters), each run placed where a bidi layout
//!   puts it, as word processors do.
//!
//! Synthetic data only. Needs pdfium (`PDFIUM_DIR` or next to the test binary); skips (passes)
//! without it.

extern crate check_agreement;
extern crate check_balance;
extern crate check_completeness;
extern crate check_dates;
extern crate check_numbers;
extern crate check_serials;
extern crate check_totals;

use std::path::PathBuf;

use model::{Document, Mode, RowKind, Source, SourceKind};
use pipeline::{Options, PageData, cell_text, convert};

fn lib_dir() -> Option<PathBuf> {
    let name = if cfg!(windows) { "pdfium.dll" } else { "libpdfium.so" };
    let mut c: Vec<PathBuf> = std::env::var_os("PDFIUM_DIR").map(PathBuf::from).into_iter().collect();
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())) {
        c.push(d.clone());
        c.extend(d.parent().map(|p| p.to_path_buf()));
    }
    c.into_iter().find(|d| d.join(name).is_file())
}

// ---------------------------------------------------------------------------------------------
// A tiny Arabic shaper for the "shapes" producer: logical letters -> presentation forms.

/// Base letters U+0621..U+064A that have presentation forms, with how many forms each has
/// (1 = isolated only, 2 = isolated + final, 4 = isolated, final, initial, medial), in the
/// order of the U+FE80.. block.
const FORMS: &[(char, u32)] = &[
    ('ء', 1),
    ('آ', 2),
    ('أ', 2),
    ('ؤ', 2),
    ('إ', 2),
    ('ئ', 4),
    ('ا', 2),
    ('ب', 4),
    ('ة', 2),
    ('ت', 4),
    ('ث', 4),
    ('ج', 4),
    ('ح', 4),
    ('خ', 4),
    ('د', 2),
    ('ذ', 2),
    ('ر', 2),
    ('ز', 2),
    ('س', 4),
    ('ش', 4),
    ('ص', 4),
    ('ض', 4),
    ('ط', 4),
    ('ظ', 4),
    ('ع', 4),
    ('غ', 4),
    ('ف', 4),
    ('ق', 4),
    ('ك', 4),
    ('ل', 4),
    ('م', 4),
    ('ن', 4),
    ('ه', 4),
    ('و', 2),
    ('ى', 2),
    ('ي', 4),
];

/// (first presentation form, number of forms) of a base letter.
fn forms(c: char) -> Option<(u32, u32)> {
    let mut at = 0xFE80;
    for &(b, n) in FORMS {
        if b == c {
            return Some((at, n));
        }
        at += n;
    }
    None
}

/// Lam + alef ligatures: (alef, isolated form); the final form is the next code point.
const LAM_ALEF: &[(char, u32)] = &[('آ', 0xFEF5), ('أ', 0xFEF7), ('إ', 0xFEF9), ('ا', 0xFEFB)];

/// One glyph per element: the presentation form(s) for a logical Arabic word, in logical order.
/// Lam-alef is one glyph. `lam_alef_letters` maps that glyph to the two letters instead of the
/// ligature code point (both happen in real files).
fn shape(word: &str, lam_alef_letters: bool) -> Vec<String> {
    let cs: Vec<char> = word.chars().collect();
    let joins_next = |c: char| forms(c).is_some_and(|(_, n)| n == 4);
    let mut out = Vec::new();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        let Some((at, n)) = forms(c) else {
            out.push(c.to_string());
            i += 1;
            continue;
        };
        let prev_joins = i > 0 && joins_next(cs[i - 1]) && forms(cs[i - 1]).is_some();
        if c == 'ل'
            && let Some(&(alef, iso)) = cs.get(i + 1).and_then(|a| LAM_ALEF.iter().find(|(x, _)| x == a))
        {
            let form = char::from_u32(iso + u32::from(prev_joins)).unwrap();
            out.push(if lam_alef_letters { format!("ل{alef}") } else { form.to_string() });
            i += 2;
            continue;
        }
        let next_joins = n == 4 && cs.get(i + 1).is_some_and(|&x| forms(x).is_some_and(|(_, m)| m > 1));
        let k = match (prev_joins, next_joins) {
            (false, false) => 0,
            (true, false) => 1,
            (false, true) => 2,
            (true, true) => 3,
        };
        out.push(char::from_u32(at + k.min(n - 1)).unwrap().to_string());
        i += 1;
    }
    out
}

/// A run drawn on a line, in visual order: `rtl` runs are shaped and their glyphs drawn right to
/// left; the others are drawn as written.
#[derive(Clone, Copy)]
struct Run<'a> {
    text: &'a str,
    rtl: bool,
}

fn r(text: &str) -> Run<'_> {
    Run { text, rtl: true }
}

fn l(text: &str) -> Run<'_> {
    Run { text, rtl: false }
}

/// A test line: the runs left to right as they appear, and the logical text they must read as.
struct Line<'a> {
    visual: Vec<Run<'a>>,
    logical: &'a str,
}

/// Glyphs of a line left to right, `None` = a word gap (no glyph, just space).
fn visual_glyphs(runs: &[Run<'_>], lam_alef_letters: bool) -> Vec<Option<String>> {
    let mut g = Vec::new();
    for (k, run) in runs.iter().enumerate() {
        if k > 0 {
            g.push(None);
        }
        let words: Vec<&str> = run.text.split(' ').collect();
        let mut words_glyphs: Vec<Vec<String>> =
            words.iter().map(|w| if run.rtl { shape(w, lam_alef_letters) } else { w.chars().map(|c| c.to_string()).collect() }).collect();
        if run.rtl {
            words_glyphs.reverse();
            for w in &mut words_glyphs {
                w.reverse();
                for c in w.iter_mut() {
                    // A bracket in a right-to-left run is drawn mirrored; its glyph is the other one.
                    *c = match c.as_str() {
                        "(" => ")".into(),
                        ")" => "(".into(),
                        _ => c.clone(),
                    };
                }
            }
        }
        for (i, w) in words_glyphs.into_iter().enumerate() {
            if i > 0 {
                g.push(None);
            }
            g.extend(w.into_iter().map(Some));
        }
    }
    g
}

// ---------------------------------------------------------------------------------------------
// The page: a ruled table, amount | details | serial (right to left), with a header and a total.

const W: f32 = 595.0;
const H: f32 = 842.0;
/// Column edges in points.
const XS: [f32; 4] = [40.0, 140.0, 520.0, 560.0];
const TOP: f32 = 60.0;
const RH: f32 = 26.0;
const SIZE: f32 = 12.0;

fn row_top(r: usize) -> f32 {
    TOP + r as f32 * RH
}

/// The cell box in pixels of the rendered page (150 dpi), as the pipeline sees it.
fn cell_px(r: usize, c: usize) -> [u32; 4] {
    let k = pdf::TEXT_DPI as f32 / 72.0;
    [(XS[c] * k) as u32, (row_top(r) * k) as u32, ((XS[c + 1] - XS[c]) * k) as u32, (RH * k) as u32]
}

fn grid_rows(n: usize) -> usize {
    n + 2
}

/// Lines of the details column (from row 1), with amounts and serials. Every case of the brief:
/// RTL runs, presentation forms with lam-alef, mixed Arabic and English, both digit sets, and
/// numbers inside Arabic text. `shaped`: krilla writes the second bracket of a mirrored pair only
/// as ActualText, which pdfium does not read, so that producer prints the line without brackets.
fn lines(shaped: bool) -> Vec<(Line<'static>, Run<'static>, &'static str)> {
    let brackets = if shaped {
        Line { visual: vec![r("رسوم خدمة")], logical: "رسوم خدمة" }
    } else {
        Line { visual: vec![r("رسوم (خدمة)")], logical: "رسوم (خدمة)" }
    };
    vec![
        (Line { visual: vec![r("إيداع نقدي")], logical: "إيداع نقدي" }, l("1,250.00"), "1"),
        (Line { visual: vec![r("سلام الاستقطاع")], logical: "سلام الاستقطاع" }, l("250.50"), "2"),
        (Line { visual: vec![r("لا يوجد إشعار")], logical: "لا يوجد إشعار" }, l("٧٥٠"), "3"),
        (Line { visual: vec![l("Microsoft 365"), r("اشتراك")], logical: "اشتراك Microsoft 365" }, l("12.00"), "4"),
        (Line { visual: vec![r("دينار"), l("1,250.00"), r("حوالة بمبلغ")], logical: "حوالة بمبلغ 1,250.00 دينار" }, l("1,000.00"), "5"),
        (Line { visual: vec![l("١٢٬٥٠٠٫٧٥"), r("رصيد سابق")], logical: "رصيد سابق ١٢٬٥٠٠٫٧٥" }, l("٣٠٠"), "6"),
        (Line { visual: vec![l("2026/118"), r("فاتورة رقم")], logical: "فاتورة رقم 2026/118" }, l("99.50"), "7"),
        (brackets, l("5.00"), "8"),
        (Line { visual: vec![l("Transfer fee 2.50 USD")], logical: "Transfer fee 2.50 USD" }, l("2.50"), "9"),
    ]
}

fn total() -> &'static str {
    // 1250 + 250.50 + 750 + 12 + 1000 + 300 + 99.50 + 5 + 2.50
    "3,669.50"
}

// ----- "shapes" producer: Type3 font, presentation forms in ToUnicode -----

fn hex_utf16(s: &str) -> String {
    s.encode_utf16().map(|u| format!("{u:04X}")).collect()
}

/// A one-page PDF from content operators, with a Type3 font F1 whose glyph `code` (1..) maps to
/// `glyphs[code - 1]` in ToUnicode. Every glyph is an ink box, so the page shows text.
fn type3_pdf(content: &str, glyphs: &[String]) -> Vec<u8> {
    let n = glyphs.len();
    assert!(n < 255);
    let cmap_entries: String = glyphs.iter().enumerate().map(|(i, g)| format!("<{:02X}> <{}>\n", i + 1, hex_utf16(g))).collect();
    let cmap = format!(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<00> <FF>\nendcodespacerange\n{n} beginbfchar\n{cmap_entries}endbfchar\nendcmap\nCMapName currentdict /CMap defineresource pop\nend\nend"
    );
    let diffs: String = (1..=n).map(|i| format!("/g{i} ")).collect();
    let procs: String = (1..=n).map(|i| format!("/g{i} 6 0 R ")).collect();
    let widths: String = (1..=n).map(|_| "500 ").collect();
    let glyph = "500 0 40 -100 460 650 d1 40 0 420 600 re f";
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {W} {H}] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>"),
        format!(
            "<< /Type /Font /Subtype /Type3 /FontBBox [0 -200 500 800] /FontMatrix [0.001 0 0 0.001 0 0] /CharProcs << {procs}>> /Encoding << /Type /Encoding /Differences [1 {diffs}] >> /FirstChar 1 /LastChar {n} /Widths [{widths}] /ToUnicode 7 0 R /Resources << >> >>"
        ),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
        format!("<< /Length {} >>\nstream\n{glyph}\nendstream", glyph.len()),
        format!("<< /Length {} >>\nstream\n{cmap}\nendstream", cmap.len()),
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

/// Ruling of the table, in PDF operators (PDF y is up).
fn ruling_ops(rows: usize) -> String {
    let mut s = String::from("0.8 w\n");
    for r in 0..=rows {
        let y = H - row_top(r);
        s += &format!("{} {y} m {} {y} l S\n", XS[0], XS[3]);
    }
    for x in XS {
        s += &format!("{x} {} m {x} {} l S\n", H - row_top(0), H - row_top(rows));
    }
    s
}

struct Glyphs(Vec<String>);

impl Glyphs {
    fn code(&mut self, g: &str) -> u8 {
        let i = self.0.iter().position(|x| x == g).unwrap_or_else(|| {
            self.0.push(g.to_string());
            self.0.len() - 1
        });
        (i + 1) as u8
    }
}

/// Draw `runs` right-aligned (`rtl`) or left-aligned in cell (r, c): one TJ, gaps as kerning.
fn type3_cell(gl: &mut Glyphs, runs: &[Run<'_>], r: usize, c: usize, lam_alef_letters: bool) -> String {
    let vis = visual_glyphs(runs, lam_alef_letters);
    let adv = SIZE * 0.5;
    let gap = SIZE * 0.6;
    let width: f32 = vis.iter().map(|g| if g.is_some() { adv } else { gap }).sum();
    let rtl = runs.iter().any(|r| r.rtl);
    let x = if rtl { XS[c + 1] - 6.0 - width } else { XS[c] + 6.0 };
    let y = H - row_top(r) - RH + 8.0;
    let mut tj = String::from("[");
    for g in &vis {
        match g {
            Some(g) => tj += &format!("<{:02X}>", gl.code(g)),
            // Kerning is in thousandths of an em, against the writing direction.
            None => tj += &format!(" {} ", -(gap / SIZE * 1000.0)),
        }
    }
    tj.push(']');
    format!("BT /F1 {SIZE} Tf {x} {y} Td {tj} TJ ET\n")
}

fn shapes_pdf(lam_alef_letters: bool) -> Vec<u8> {
    let ls = lines(false);
    let rows = grid_rows(ls.len());
    let mut gl = Glyphs(Vec::new());
    let mut content = ruling_ops(rows);
    content += &type3_cell(&mut gl, &[r("المبلغ")], 0, 0, lam_alef_letters);
    content += &type3_cell(&mut gl, &[r("التفاصيل")], 0, 1, lam_alef_letters);
    content += &type3_cell(&mut gl, &[r("ت")], 0, 2, lam_alef_letters);
    for (i, (line, amount, serial)) in ls.iter().enumerate() {
        content += &type3_cell(&mut gl, &[*amount], i + 1, 0, lam_alef_letters);
        content += &type3_cell(&mut gl, &line.visual, i + 1, 1, lam_alef_letters);
        content += &type3_cell(&mut gl, &[l(serial)], i + 1, 2, lam_alef_letters);
    }
    content += &type3_cell(&mut gl, &[l(total())], rows - 1, 0, lam_alef_letters);
    content += &type3_cell(&mut gl, &[r("المجموع")], rows - 1, 1, lam_alef_letters);
    type3_pdf(&content, &gl.0)
}

// ----- "shaped" producer: krilla with an embedded Arabic font -----

static NASKH: &[u8] = include_bytes!("../../../exporters/pdf-ocr/fonts/NotoNaskhArabic-Regular.ttf");
static SANS: &[u8] = include_bytes!("../../../exporters/pdf-ocr/fonts/NotoSans-Regular.ttf");

fn shaped_pdf() -> Vec<u8> {
    use krilla::geom::{PathBuilder, Point, Rect};
    use krilla::text::{Font, TextDirection};
    let ar = Font::new(NASKH.into(), 0).expect("naskh");
    let lat = Font::new(SANS.into(), 0).expect("sans");
    let ls = lines(true);
    let rows = grid_rows(ls.len());
    let mut doc = krilla::Document::new();
    let mut page = doc.start_page_with(krilla::page::PageSettings::from_wh(W, H).unwrap());
    let mut s = page.surface();
    let mut pb = PathBuilder::new();
    for r in 0..=rows {
        pb.push_rect(Rect::from_xywh(XS[0], row_top(r), XS[3] - XS[0], 0.8).unwrap());
    }
    for x in XS {
        pb.push_rect(Rect::from_xywh(x, row_top(0), 0.8, row_top(rows) - row_top(0)).unwrap());
    }
    s.draw_path(&pb.finish().unwrap());
    // Runs placed left to right from estimated widths (generous, so runs never overlap).
    let mut cell = |runs: &[Run<'_>], r: usize, c: usize| {
        let est = |run: &Run<'_>| run.text.chars().count() as f32 * SIZE * 0.62;
        let gap = SIZE * 0.8;
        let width: f32 = runs.iter().map(est).sum::<f32>() + gap * (runs.len() as f32 - 1.0);
        let rtl = runs.iter().any(|r| r.rtl);
        let mut x = if rtl { XS[c + 1] - 6.0 - width } else { XS[c] + 6.0 };
        let baseline = row_top(r) + RH - 8.0;
        for run in runs {
            let (font, dir) = if run.rtl {
                (ar.clone(), TextDirection::RightToLeft)
            } else if run.text.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c)) {
                (ar.clone(), TextDirection::LeftToRight)
            } else {
                (lat.clone(), TextDirection::LeftToRight)
            };
            s.draw_text(Point::from_xy(x, baseline), font, SIZE, run.text, false, dir);
            x += est(run) + gap;
        }
    };
    cell(&[r("المبلغ")], 0, 0);
    cell(&[r("التفاصيل")], 0, 1);
    cell(&[r("ت")], 0, 2);
    for (i, (line, amount, serial)) in ls.iter().enumerate() {
        cell(&[*amount], i + 1, 0);
        cell(&line.visual, i + 1, 1);
        cell(&[l(serial)], i + 1, 2);
    }
    cell(&[l(total())], rows - 1, 0);
    cell(&[r("المجموع")], rows - 1, 1);
    s.finish();
    page.finish();
    doc.finish().expect("pdf")
}

// ---------------------------------------------------------------------------------------------

fn decode(bytes: &[u8]) -> Option<PageData> {
    let dir = lib_dir()?;
    let mut d = pdf::decode(bytes, None, &dir).expect("decode");
    assert_eq!(d.kind, SourceKind::Text, "read from the text layer, no OCR");
    Some(d.pages.remove(0))
}

fn debug(p: &PageData) {
    if std::env::var_os("ARABIC_DEBUG").is_some() {
        for c in &p.chars {
            eprintln!("{:?} U+{:04X} {:?}", c.ch, c.ch as u32, c.bbox);
        }
    }
}

/// Each details cell, read straight from the text layer, is the logical text.
fn cells_read_logically(p: &PageData, shaped: bool) {
    let ls = lines(shaped);
    let got: Vec<String> = (0..ls.len()).map(|i| cell_text(&p.chars, cell_px(i + 1, 1))).collect();
    let want: Vec<&str> = ls.iter().map(|(l, _, _)| l.logical).collect();
    assert_eq!(got, want);
    let amounts: Vec<String> = (0..ls.len()).map(|i| cell_text(&p.chars, cell_px(i + 1, 0))).collect();
    assert_eq!(amounts, ls.iter().map(|(_, a, _)| a.text).collect::<Vec<_>>(), "numbers stay left to right");
    assert_eq!(cell_text(&p.chars, cell_px(0, 1)), "التفاصيل");
    assert_eq!(cell_text(&p.chars, cell_px(grid_rows(ls.len()) - 1, 0)), total());
}

fn opts() -> Options {
    Options { mode: Mode::Fast, source: Source { sha256: "0".repeat(64), kind: SourceKind::Text, pages: 1, locked: false, name: Some("arabic.pdf".into()) } }
}

/// The whole conversion: the details column holds the logical text and amounts parse.
fn document_reads_logically(p: PageData, shaped: bool) {
    let (doc, _) = convert(&[p], &opts());
    let ls = lines(shaped);
    let t = doc.tables.first().unwrap_or_else(|| panic!("a table; flags {:?}", flags(&doc)));
    let details = t
        .columns
        .iter()
        .find(|c| c.header.as_deref() == Some("التفاصيل"))
        .unwrap_or_else(|| panic!("details column in {:?}", t.columns.iter().map(|c| &c.header).collect::<Vec<_>>()));
    let data: Vec<String> =
        t.rows.iter().filter(|r| r.kind == RowKind::Data).map(|r| r.cell(&details.key).map(|c| c.raw.clone()).unwrap_or_default()).collect();
    assert_eq!(data, ls.iter().map(|(l, _, _)| l.logical.to_string()).collect::<Vec<_>>(), "flags {:?}", flags(&doc));
    let amount = t.columns.iter().find(|c| c.role.is_money()).expect("amount column");
    let amounts: Vec<String> =
        t.rows.iter().filter(|r| r.kind == RowKind::Data).map(|r| r.cell(&amount.key).map(|c| c.raw.clone()).unwrap_or_default()).collect();
    assert_eq!(amounts, ls.iter().map(|(_, a, _)| a.text.to_string()).collect::<Vec<_>>());
    assert!(!flags(&doc).iter().any(|f| f.contains("txo_")), "no text-order flags: {:?}", flags(&doc));
}

fn flags(d: &Document) -> Vec<String> {
    d.flags.iter().filter(|f| f.is_open()).map(|f| format!("{} {}", f.check, f.reason)).collect()
}

#[test]
fn the_test_shaper_makes_presentation_forms_of_the_letters() {
    // The shaper is test input only; check it against Unicode's own decompositions.
    use unicode_normalization::UnicodeNormalization;
    for w in ["إيداع", "الاستقطاع", "سلام", "لا", "مستشفى", "رصيد"] {
        let g: String = shape(w, false).concat();
        assert!(g.chars().all(|c| ('\u{FE70}'..='\u{FEFF}').contains(&c)), "{w}: {g}");
        assert_eq!(g.nfkc().collect::<String>(), w);
    }
    assert_eq!(shape("سلام", false), ["\u{FEB3}", "\u{FEFC}", "\u{FEE1}"]);
}

#[test]
fn presentation_forms_layer_reads_logically() {
    let Some(p) = decode(&shapes_pdf(false)) else {
        eprintln!("skip: pdfium not found (set PDFIUM_DIR)");
        return;
    };
    debug(&p);
    cells_read_logically(&p, false);
    document_reads_logically(p, false);
}

#[test]
fn lam_alef_glyph_with_two_letters_reads_logically() {
    let Some(p) = decode(&shapes_pdf(true)) else {
        eprintln!("skip: pdfium not found (set PDFIUM_DIR)");
        return;
    };
    debug(&p);
    cells_read_logically(&p, false);
}

#[test]
fn shaped_font_layer_reads_logically() {
    let Some(p) = decode(&shaped_pdf()) else {
        eprintln!("skip: pdfium not found (set PDFIUM_DIR)");
        return;
    };
    debug(&p);
    cells_read_logically(&p, true);
    document_reads_logically(p, true);
}
