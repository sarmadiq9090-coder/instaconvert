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

mod layout;

use std::io::Write;
use std::sync::Arc;

use krilla::geom::{Point, Size, Transform};
use krilla::num::NormalizedF32;
use krilla::paint::Fill;
use krilla::text::{Font, TextDirection};
use linkme::distributed_slice;
use model::walk::display_text;
use model::{CropRef, Document, EXPORTERS, ExportOpts, Exporter, Page, REASONS, Reason, Role};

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

/// Text pieces on one page: (text, [x, y, w, h] in page pixels, how it fits its box).
pub fn page_words(doc: &Document, page: &Page) -> Vec<(String, [f32; 4], Fit)> {
    let fbox = |b: [u32; 4]| b.map(|v| v as f32);
    if !page.words.is_empty() {
        // A word the user fixed is searchable as fixed.
        return page
            .words
            .iter()
            .map(|w| (w.fix.as_ref().map_or(w.text.as_str(), |f| f.raw.as_str()), w.bbox))
            .filter(|(t, _)| !t.trim().is_empty())
            .map(|(t, b)| (t.to_string(), fbox(b), Fit::Exact))
            .collect();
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
            for run in place(&fonts, &text, bbox.map(|v| v * k), fit) {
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
        s.finish();
        page.finish();
    }
    pdf.finish().map_err(|e| format!("pdf: {e:?}"))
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
