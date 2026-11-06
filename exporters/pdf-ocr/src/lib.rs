//! Searchable PDF: every page is the page image the worker rendered, with an invisible
//! text layer on top so the PDF can be searched and copied.
//!
//! Rules found by the prototype (dev/exporters-ui.md):
//! - krilla has no invisible render mode, so text is filled with opacity 0;
//! - text is drawn ONE WORD AT A TIME at its box, with the direction set per word
//!   (Arabic words RTL, numbers LTR even in Arabic-Indic digits). A whole RTL line drawn
//!   at once reversed "٥٨٩٠٠٠";
//! - Arabic-block characters use Noto Naskh Arabic, everything else Noto Sans (both OFL,
//!   embedded and subset by krilla, with ToUnicode so copied text is the original text).
//!
//! Words come from `Page.words` (every OCR token or text-layer word, exact boxes). Pages
//! without words fall back to cell boxes (`crop_ref`) and printed totals, so a table-only
//! document is still searchable.
//!
//! A fix goes into the text layer in place of what was read, so search and copy give the value
//! in effect. The page image is never changed, so it still shows the original there, and when
//! anything was fixed a last page lists each original with its fix, in plain sight: otherwise
//! nothing would tell a reader that the text under a page differs from its picture.

mod layout;

use std::io::Write;
use std::sync::Arc;

use krilla::geom::{Point, Size, Transform};
use krilla::num::NormalizedF32;
use krilla::paint::Fill;
use krilla::text::{Font, TextDirection};
use linkme::distributed_slice;
use model::walk::display_text;
use model::walk::t;
use model::{Cell, CropRef, Document, EXPORTERS, ExportOpts, Exporter, Lang, Page, REASONS, Reason, Role};

pub use layout::{Fit, Placed, place};

pub struct PdfOcr;

#[distributed_slice(EXPORTERS)]
static PDF: &dyn Exporter = &PdfOcr;

static PDF_REASONS: &[Reason] = &[
    Reason {
        key: "pdf_no_pages",
        ar: "صور الصفحات غير متوفرة؛ تعذّر إنشاء PDF قابل للبحث",
        en: "Page images are not available, so no searchable PDF could be made",
    },
    Reason { key: "pdf_page_missing", ar: "صورة الصفحة {n} غير متوفرة", en: "The image of page {n} is not available" },
    Reason {
        key: "pdf_fixes_note",
        ar: "صور الصفحات تُظهر الأصل كما قُرئ؛ النص المخفي فيها للبحث والنسخ يحمل القيمة المعتمدة.",
        en: "The page images show the original as read; their hidden text for search and copy has the value used.",
    },
];

#[distributed_slice(REASONS)]
static PDF_REASONS_REG: &[Reason] = PDF_REASONS;

static NASKH: &[u8] = include_bytes!("../fonts/NotoNaskhArabic-Regular.ttf");
static SANS: &[u8] = include_bytes!("../fonts/NotoSans-Regular.ttf");

/// Which embedded font a run uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Face {
    Arabic,
    Latin,
}

/// The two embedded fonts, parsed once per export (for measuring).
pub struct Fonts {
    ar: rustybuzz::Face<'static>,
    lat: rustybuzz::Face<'static>,
}

impl Fonts {
    pub fn load() -> Result<Self, String> {
        let ar = rustybuzz::Face::from_slice(NASKH, 0).ok_or("font: Noto Naskh Arabic")?;
        let lat = rustybuzz::Face::from_slice(SANS, 0).ok_or("font: Noto Sans")?;
        Ok(Self { ar, lat })
    }
    fn face(&self, f: Face) -> &rustybuzz::Face<'static> {
        match f {
            Face::Arabic => &self.ar,
            Face::Latin => &self.lat,
        }
    }
    pub fn covers(&self, f: Face, c: char) -> bool {
        self.face(f).glyph_index(c).is_some()
    }
    /// Advance of `text` in em units, shaped the way krilla shapes it.
    pub fn advance_em(&self, f: Face, text: &str, rtl: bool) -> f32 {
        let face = self.face(f);
        let mut b = rustybuzz::UnicodeBuffer::new();
        b.push_str(text);
        b.guess_segment_properties();
        b.set_direction(if rtl { rustybuzz::Direction::RightToLeft } else { rustybuzz::Direction::LeftToRight });
        let out = rustybuzz::shape(face, &[], b);
        let sum: i32 = out.glyph_positions().iter().map(|p| p.x_advance).sum();
        sum as f32 / f32::from(face.units_per_em().max(1) as u16)
    }
}

/// Fixed cells on one page: the cell, its box, and whether it holds a number.
fn fixed_cells<'a>(doc: &'a Document, page: &Page) -> Vec<(&'a Cell, [u32; 4], bool)> {
    let mut out = Vec::new();
    for t in &doc.tables {
        for c in t.rows.iter().flat_map(|r| &r.cells).filter(|c| c.fix.is_some()) {
            if let Some(crop) = c.crop_ref.as_ref().filter(|x| x.page == page.i) {
                let role = t.columns.iter().find(|k| k.key == c.col).map_or(Role::Other, |k| k.role);
                out.push((c, crop.bbox, role.is_money() || role == Role::Quantity));
            }
        }
    }
    out
}

/// The page words a fixed cell replaces: those inside its box that are words of what was read.
/// Any other word in the box stays: a word is dropped from the layer only when it is known to
/// be the cell's, and a leftover beside the fix is better than a lost word.
fn words_of_cell(page: &Page, raw: &str, b: [u32; 4], gone: &mut [bool]) {
    let mut left: Vec<&str> = raw.split_whitespace().collect();
    for (i, w) in page.words.iter().enumerate() {
        let (cx, cy) = (u64::from(w.bbox[0]) * 2 + u64::from(w.bbox[2]), u64::from(w.bbox[1]) * 2 + u64::from(w.bbox[3]));
        let (x0, y0, x1, y1) = (u64::from(b[0]) * 2, u64::from(b[1]) * 2, (u64::from(b[0]) + u64::from(b[2])) * 2, (u64::from(b[1]) + u64::from(b[3])) * 2);
        if gone[i] || cx < x0 || cx >= x1 || cy < y0 || cy >= y1 {
            continue;
        }
        if let Some(k) = left.iter().position(|t| *t == w.text) {
            left.swap_remove(k);
            gone[i] = true;
        }
    }
}

/// Text pieces on one page: (text, [x, y, w, h] in page pixels, how it fits its box).
pub fn page_words(doc: &Document, page: &Page) -> Vec<(String, [f32; 4], Fit)> {
    let fbox = |b: [u32; 4]| b.map(|v| v as f32);
    if !page.words.is_empty() {
        let cells = fixed_cells(doc, page);
        let mut gone = vec![false; page.words.len()];
        for (c, b, _) in &cells {
            words_of_cell(page, &c.raw, *b, &mut gone);
        }
        // A word the user fixed is searchable as fixed, and so is a fixed cell.
        let words = page
            .words
            .iter()
            .zip(&gone)
            .filter(|(_, g)| !**g)
            .map(|(w, _)| (w.fix.as_ref().map_or(w.text.as_str(), |f| f.raw.as_str()), w.bbox))
            .filter(|(t, _)| !t.trim().is_empty())
            .map(|(t, b)| (t.to_string(), fbox(b), Fit::Exact));
        let fixes = cells
            .iter()
            .map(|(c, b, numeric)| (display_text(c).trim().to_string(), fbox(*b), if *numeric { Fit::CellEnd } else { Fit::Cell }))
            .filter(|(t, ..)| !t.is_empty());
        return words.chain(fixes).collect();
    }
    let mut out = Vec::new();
    let mut push = |text: &str, crop: Option<&CropRef>, numeric: bool| {
        let Some(c) = crop.filter(|c| c.page == page.i) else { return };
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        out.push((text.to_string(), fbox(c.bbox), if numeric { Fit::CellEnd } else { Fit::Cell }));
    };
    for t in &doc.tables {
        for r in &t.rows {
            for c in &r.cells {
                let role = t.columns.iter().find(|k| k.key == c.col).map_or(Role::Other, |k| k.role);
                push(display_text(c), c.crop_ref.as_ref(), role.is_money() || role == Role::Quantity);
            }
        }
        for p in [&t.printed_total, &t.opening_balance].into_iter().flatten() {
            push(&p.raw, p.crop_ref.as_ref(), true);
        }
        if let Some(w) = &t.words {
            push(&w.raw, w.crop_ref.as_ref(), false);
        }
    }
    for b in doc.blocks.iter().filter(|b| b.page == page.i) {
        if let Some(bb) = b.bbox {
            push(&b.text, Some(&CropRef { page: b.page, bbox: bb, sha256: None }), false);
        }
    }
    for f in &doc.fields {
        push(f.fix.as_ref().map_or(f.raw.as_str(), |x| x.raw.as_str()), f.crop_ref.as_ref(), false);
    }
    out
}

pub fn build(doc: &Document, opts: &ExportOpts<'_>) -> Result<Vec<u8>, String> {
    let images = opts.images.ok_or("pdf_no_pages")?;
    if doc.pages.is_empty() {
        return Err("pdf_no_pages".into());
    }
    let fonts = Fonts::load()?;
    let ar = Font::new(NASKH.into(), 0).ok_or("font: Noto Naskh Arabic")?;
    let lat = Font::new(SANS.into(), 0).ok_or("font: Noto Sans")?;
    let mut pdf = krilla::Document::new();
    for p in &doc.pages {
        let png = images.page_png(p.i).ok_or_else(|| format!("pdf_page_missing:{}", p.i + 1))?;
        let image = krilla::image::Image::from_png(Arc::new(png).into(), true).map_err(|e| format!("pdf_page_missing:{}: {e}", p.i + 1))?;
        let k = 72.0 / p.dpi.max(1) as f32;
        let (wpx, hpx) = if p.width > 0 && p.height > 0 { (p.width, p.height) } else { (image.size().0, image.size().1) };
        let (w, h) = (wpx as f32 * k, hpx as f32 * k);
        let settings = krilla::page::PageSettings::from_wh(w, h).ok_or("page size")?;
        let mut page = pdf.start_page_with(settings);
        let mut s = page.surface();
        s.draw_image(image, Size::from_wh(w, h).ok_or("page size")?);
        s.set_fill(Some(Fill { opacity: NormalizedF32::ZERO, ..Default::default() }));
        for (text, bbox, fit) in page_words(doc, p) {
            draw(&mut s, &fonts, &ar, &lat, &text, bbox.map(|v| v * k), fit);
        }
        s.finish();
        page.finish();
    }
    fixes_pages(&mut pdf, doc, opts.lang, &fonts, &ar, &lat)?;
    pdf.finish().map_err(|e| format!("pdf: {e:?}"))
}

/// Draw `text` in `bbox` (points) with the surface's current fill.
fn draw(s: &mut krilla::surface::Surface<'_>, fonts: &Fonts, ar: &Font, lat: &Font, text: &str, bbox: [f32; 4], fit: Fit) {
    for run in place(fonts, text, bbox, fit) {
        let font = match run.face {
            Face::Arabic => ar.clone(),
            Face::Latin => lat.clone(),
        };
        let dir = if run.rtl { TextDirection::RightToLeft } else { TextDirection::LeftToRight };
        s.push_transform(&Transform::from_row(run.scale_x, 0.0, 0.0, 1.0, run.x, run.baseline));
        s.draw_text(Point::from_xy(0.0, 0.0), font, run.size, &run.text, false, dir);
        s.pop();
    }
}

/// One row of the list of fixes: where, original, value used, status.
pub fn fix_rows(doc: &Document, l: Lang) -> Vec<[String; 4]> {
    ooxml::review_flags(doc, false)
        .into_iter()
        .filter(|f| ooxml::has_fix(doc, f))
        .map(|f| {
            let (_, orig, used) = ooxml::review_texts(doc, f);
            [ooxml::fix_where(doc, f, l), orig, used, ooxml::status_label(f, l)]
        })
        .collect()
}

/// A4 pages after the document's own: every fix with its original, in visible text. None when
/// nothing was fixed, so an untouched document keeps exactly its own pages.
fn fixes_pages(pdf: &mut krilla::Document, doc: &Document, l: Lang, fonts: &Fonts, ar: &Font, lat: &Font) -> Result<(), String> {
    const W: f32 = 595.0;
    const H: f32 = 842.0;
    const MARGIN: f32 = 40.0;
    const ROW: f32 = 22.0;
    const ROWS_PER_PAGE: usize = 32;
    let rows = fix_rows(doc, l);
    let head = [t("exp_where", l), t("exp_original", l), t("exp_value", l), t("exp_status", l)];
    // Columns right to left in Arabic, as the Review parts of the other formats read.
    let order: [usize; 4] = if l == Lang::Ar { [3, 2, 1, 0] } else { [0, 1, 2, 3] };
    let weights = [3.0, 3.0, 3.0, 2.0];
    let unit = (W - 2.0 * MARGIN) / weights.iter().sum::<f32>();
    let mut col = [[0.0f32; 2]; 4];
    let mut x = MARGIN;
    for i in order {
        col[i] = [x, weights[i] * unit];
        x += weights[i] * unit;
    }
    for chunk in rows.chunks(ROWS_PER_PAGE) {
        let settings = krilla::page::PageSettings::from_wh(W, H).ok_or("page size")?;
        let mut page = pdf.start_page_with(settings);
        let mut s = page.surface();
        s.set_fill(Some(Fill::default()));
        // In Arabic numbers too sit under their headings, on the right of each column.
        let fit = if l == Lang::Ar { Fit::CellEnd } else { Fit::Cell };
        draw(&mut s, fonts, ar, lat, &t("exp_review", l), [MARGIN, 30.0, W - 2.0 * MARGIN, 30.0], fit);
        draw(&mut s, fonts, ar, lat, &t("pdf_fixes_note", l), [MARGIN, 60.0, W - 2.0 * MARGIN, 20.0], fit);
        let mut y = 90.0;
        for (i, h) in head.iter().enumerate() {
            draw(&mut s, fonts, ar, lat, h, [col[i][0], y, col[i][1], ROW], fit);
        }
        for row in chunk {
            y += ROW;
            for (i, text) in row.iter().enumerate() {
                draw(&mut s, fonts, ar, lat, text, [col[i][0], y, col[i][1], ROW], fit);
            }
        }
        s.finish();
        page.finish();
    }
    Ok(())
}

impl Exporter for PdfOcr {
    fn id(&self) -> &'static str {
        "pdf"
    }
    fn ext(&self) -> &'static str {
        "pdf"
    }
    fn mime(&self) -> &'static str {
        "application/pdf"
    }
    fn order(&self) -> u32 {
        60
    }
    fn export(&self, doc: &Document, opts: &ExportOpts<'_>, out: &mut dyn Write) -> Result<(), String> {
        let b = build(doc, opts)?;
        out.write_all(&b).map_err(|e| e.to_string())
    }
}
