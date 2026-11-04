//! Page images, one file per page, in a zip (`page-001.png` …). The pixels come from
//! the page renders the worker produced (`model::Images`, the pdf/render output: the
//! deskewed page the cell boxes refer to), so an image export needs no PDF parsing.
//! Nothing from the document text is written into the files or the zip names.

use std::io::Write;

use linkme::distributed_slice;
use model::{Document, EXPORTERS, ExportOpts, Exporter, Images, REASONS, Reason};
use ooxml::Package;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Png,
    Jpg,
}

pub struct PageImages(pub Kind);

#[distributed_slice(EXPORTERS)]
static PNG: &dyn Exporter = &PageImages(Kind::Png);
#[distributed_slice(EXPORTERS)]
static JPG: &dyn Exporter = &PageImages(Kind::Jpg);

static IMG_REASONS: &[Reason] = &[
    Reason { key: "img_no_pages", ar: "صور الصفحات غير متوفرة لهذا الملف", en: "Page images are not available for this file" },
    Reason { key: "img_page_missing", ar: "صورة الصفحة {n} غير متوفرة", en: "The image of page {n} is not available" },
];

#[distributed_slice(REASONS)]
static IMG_REASONS_REG: &[Reason] = IMG_REASONS;

/// JPEG quality when we have to encode from the PNG ourselves.
const JPEG_QUALITY: u8 = 90;

fn jpeg_from_png(png: &[u8]) -> Option<Vec<u8>> {
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?;
    let mut out = Vec::new();
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY);
    // Grey pages stay grey (smaller files); anything else becomes RGB (JPEG has no alpha).
    match img {
        image::DynamicImage::ImageLuma8(g) => g.write_with_encoder(enc).ok()?,
        other => other.to_rgb8().write_with_encoder(enc).ok()?,
    }
    Some(out)
}

fn page_bytes(kind: Kind, images: &dyn Images, page: u32) -> Option<Vec<u8>> {
    match kind {
        Kind::Png => images.page_png(page),
        Kind::Jpg => images.page_jpeg(page).or_else(|| images.page_png(page).and_then(|p| jpeg_from_png(&p))),
    }
}

/// Page count: the pages the pipeline produced, else the source's page count.
fn page_count(doc: &Document) -> u32 {
    if doc.pages.is_empty() { doc.source.pages } else { doc.pages.len() as u32 }
}

pub fn build(kind: Kind, doc: &Document, opts: &ExportOpts<'_>) -> Result<Vec<u8>, String> {
    let images = opts.images.ok_or("img_no_pages")?;
    let n = page_count(doc);
    if n == 0 {
        return Err("img_no_pages".into());
    }
    let ext = match kind {
        Kind::Png => "png",
        Kind::Jpg => "jpg",
    };
    let mut pkg = Package::new();
    for i in 0..n {
        let page = doc.pages.get(i as usize).map_or(i, |p| p.i);
        let bytes = page_bytes(kind, images, page).ok_or_else(|| format!("img_page_missing:{}", page + 1))?;
        pkg.add(&format!("page-{:03}.{ext}", page + 1), &bytes)?;
    }
    let mut out = Vec::new();
    pkg.finish_into(&mut out)?;
    Ok(out)
}

impl Exporter for PageImages {
    fn id(&self) -> &'static str {
        match self.0 {
            Kind::Png => "png",
            Kind::Jpg => "jpg",
        }
    }
    /// Always a zip, even for one page, so a download is one file of one type.
    fn ext(&self) -> &'static str {
        "zip"
    }
    fn mime(&self) -> &'static str {
        "application/zip"
    }
    fn order(&self) -> u32 {
        match self.0 {
            Kind::Jpg => 40,
            Kind::Png => 41,
        }
    }
    fn export(&self, doc: &Document, opts: &ExportOpts<'_>, out: &mut dyn Write) -> Result<(), String> {
        let b = build(self.0, doc, opts)?;
        out.write_all(&b).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::build::doc;
    use model::{CropRef, Lang, Page};

    struct Fake(Vec<Vec<u8>>);
    impl Images for Fake {
        fn crop_png(&self, _: &CropRef) -> Option<Vec<u8>> {
            None
        }
        fn page_png(&self, page: u32) -> Option<Vec<u8>> {
            self.0.get(page as usize).cloned()
        }
    }

    fn png(w: u32, h: u32, v: u8) -> Vec<u8> {
        let g = image::GrayImage::from_pixel(w, h, image::Luma([v]));
        let mut out = Vec::new();
        g.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    fn two_pages() -> (Document, Fake) {
        let mut d = doc(vec![]);
        d.source.pages = 2;
        d.pages = (0..2).map(|i| Page { i, dpi: 150, width: 40, height: 30, ..Default::default() }).collect();
        (d, Fake(vec![png(40, 30, 200), png(40, 30, 10)]))
    }

    fn names(zip_bytes: &[u8]) -> Vec<String> {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes)).unwrap();
        (0..z.len()).map(|i| z.by_index(i).unwrap().name().unwrap().to_string()).collect()
    }

    #[test]
    fn png_and_jpg_one_file_per_page() {
        let (d, f) = two_pages();
        let o = ExportOpts { lang: Lang::Ar, review: false, images: Some(&f) };
        let z = build(Kind::Png, &d, &o).unwrap();
        assert_eq!(names(&z), vec!["page-001.png", "page-002.png"]);
        let z = build(Kind::Jpg, &d, &o).unwrap();
        assert_eq!(names(&z), vec!["page-001.jpg", "page-002.jpg"]);
        let mut a = zip::ZipArchive::new(std::io::Cursor::new(&z)).unwrap();
        let mut b = Vec::new();
        std::io::Read::read_to_end(&mut a.by_index(1).unwrap(), &mut b).unwrap();
        let img = image::load_from_memory_with_format(&b, image::ImageFormat::Jpeg).unwrap();
        assert_eq!((img.width(), img.height()), (40, 30));
    }

    #[test]
    fn missing_pages_are_an_error_not_an_empty_zip() {
        let (d, _) = two_pages();
        let o = ExportOpts { lang: Lang::Ar, review: false, images: None };
        assert_eq!(build(Kind::Png, &d, &o).unwrap_err(), "img_no_pages");
        let f = Fake(vec![png(4, 4, 0)]);
        let o = ExportOpts { lang: Lang::Ar, review: false, images: Some(&f) };
        assert_eq!(build(Kind::Png, &d, &o).unwrap_err(), "img_page_missing:2");
    }
}
