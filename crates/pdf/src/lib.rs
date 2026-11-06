//! Input decoding: PDF via pdfium (text layer + renders) and images via `image`.
//! Runs only inside the sandboxed worker: these parsers see untrusted bytes.

use std::path::Path;

use image::GrayImage;
use model::{SourceKind, TextChar};
use pdfium_render::prelude::*;
use pipeline::PageData;

/// Render resolution for pages that have a text layer (grid detection only).
pub const TEXT_DPI: u32 = 150;
/// Render resolution for scanned pages (OCR).
pub const SCAN_DPI: u32 = 300;
/// Refuse absurd page counts and sizes (decompression bombs).
pub const MAX_PAGES: usize = 500;
pub const MAX_SIDE_PX: u32 = 12_000;

#[derive(Debug, PartialEq, Eq)]
pub enum InputError {
    /// pdfium.dll could not be loaded.
    NoPdfium(String),
    /// The PDF needs a password (or the given one is wrong).
    Password,
    Corrupt(String),
    TooBig,
    Unsupported,
}

impl std::fmt::Display for InputError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            InputError::NoPdfium(e) => write!(f, "pdfium: {e}"),
            InputError::Password => f.write_str("password"),
            InputError::Corrupt(e) => write!(f, "corrupt: {e}"),
            InputError::TooBig => f.write_str("too_big"),
            InputError::Unsupported => f.write_str("unsupported"),
        }
    }
}

pub struct Decoded {
    pub kind: SourceKind,
    pub pages: Vec<PageData>,
    pub locked: bool,
}

/// How many rendered pages may be in memory at once: a batch ends at whichever comes first.
/// Bounded in pixels because a page's size is up to the document, and a page's size decides the
/// peak memory. Text pages (150 dpi) are a quarter of the size of scanned ones (300 dpi).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatchLimit {
    pub pages: usize,
    pub pixels: u64,
}

impl BatchLimit {
    /// About 8 A4 pages at 300 dpi.
    pub const DEFAULT: Self = Self { pages: 32, pixels: 70_000_000 };
}

pub fn sniff(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"%PDF") || bytes.len() > 1024 && bytes[..1024].windows(4).any(|w| w == b"%PDF") {
        Some("pdf")
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpeg")
    } else {
        None
    }
}

/// Decode any supported input, every page into memory. `lib_dir` holds pdfium.dll (next to the
/// exe). A long document needs [`Reader`].
pub fn decode(bytes: &[u8], password: Option<&str>, lib_dir: &Path) -> Result<Decoded, InputError> {
    let mut r = Reader::open(bytes, password, lib_dir)?;
    let mut pages = Vec::with_capacity(r.pages() as usize);
    loop {
        let batch = r.next_batch(BatchLimit { pages: 1, pixels: u64::MAX })?;
        if batch.is_empty() {
            break;
        }
        pages.extend(batch);
    }
    Ok(Decoded { kind: r.kind(), pages, locked: r.locked() })
}

pub fn decode_image(bytes: &[u8]) -> Result<Decoded, InputError> {
    Ok(Decoded { kind: SourceKind::Image, pages: vec![PageData { i: 0, dpi: SCAN_DPI, image: image_page(bytes)?, chars: vec![] }], locked: false })
}

fn image_page(bytes: &[u8]) -> Result<GrayImage, InputError> {
    let mut r = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().map_err(|e| InputError::Corrupt(e.to_string()))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE_PX);
    limits.max_image_height = Some(MAX_SIDE_PX);
    limits.max_alloc = Some(512 * 1024 * 1024);
    r.limits(limits.clone());
    let err = |e| match e {
        image::ImageError::Limits(_) => InputError::TooBig,
        e => InputError::Corrupt(e.to_string()),
    };
    let mut dec = r.into_decoder().map_err(err)?;
    // `into_decoder` sets the limits but, unlike `decode`, does not reserve the buffer.
    limits.reserve(image::ImageDecoder::total_bytes(&dec)).map_err(err)?;
    // Phone cameras store the turn in EXIF and leave the pixels sideways. A missing or
    // unreadable tag means upright; the pipeline's own orientation check still runs after.
    let turn = image::ImageDecoder::orientation(&mut dec).unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::ImageLuma8(image::DynamicImage::from_decoder(dec).map_err(err)?.into_luma8());
    img.apply_orientation(turn);
    let mut g = img.into_luma8();
    // Phone photos and screenshots are often small: bring them near 300 dpi A4 width.
    if g.width() < 1600 {
        // Never past MAX_SIDE_PX: the parent refuses larger pages (long phone screenshots).
        let k = (2480.0 / g.width() as f32).min(2.0).min(MAX_SIDE_PX as f32 / g.width().max(g.height()) as f32);
        if k > 1.05 {
            g = image::imageops::resize(&g, (g.width() as f32 * k) as u32, (g.height() as f32 * k) as u32, image::imageops::FilterType::CatmullRom);
        }
    }
    Ok(g)
}

/// pdfium-render binds the library once per process: a second `bind_to_library` fails.
/// The first successful binding is kept and reused by every later conversion (the
/// `thread_safe` feature serialises calls). A failed bind is not cached, so a later call
/// with the right `lib_dir` can still succeed.
static PDFIUM: std::sync::OnceLock<Pdfium> = std::sync::OnceLock::new();
static BIND_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn bind(lib_dir: &Path) -> Result<&'static Pdfium, InputError> {
    if let Some(p) = PDFIUM.get() {
        return Ok(p);
    }
    let _g = BIND_LOCK.lock().map_err(|e| InputError::NoPdfium(e.to_string()))?;
    if let Some(p) = PDFIUM.get() {
        return Ok(p);
    }
    let b = Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(lib_dir)).map_err(|e| InputError::NoPdfium(format!("{e:?}")))?;
    Ok(PDFIUM.get_or_init(|| Pdfium::new(b)))
}

enum Input<'a> {
    Pdf(PdfDocument<'a>),
    /// A picture is one page, decoded on opening.
    Image(Option<GrayImage>),
}

/// An opened input, rendered a few pages at a time, in page order. Every page of the document
/// comes out or the call fails: a page that cannot be loaded is an error, never the end.
pub struct Reader<'a> {
    input: Input<'a>,
    pages: u32,
    next: u32,
    locked: bool,
    any_text: bool,
    any_scan: bool,
}

impl<'a> Reader<'a> {
    pub fn open(bytes: &'a [u8], password: Option<&str>, lib_dir: &Path) -> Result<Self, InputError> {
        let image = |g: GrayImage| Self { input: Input::Image(Some(g)), pages: 1, next: 0, locked: false, any_text: false, any_scan: false };
        match sniff(bytes) {
            Some("pdf") => {
                let doc = bind(lib_dir)?.load_pdf_from_byte_slice(bytes, password).map_err(|e| match e {
                    PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => InputError::Password,
                    e => InputError::Corrupt(format!("{e:?}")),
                })?;
                let n = doc.pages().len() as usize;
                if n > MAX_PAGES {
                    return Err(InputError::TooBig);
                }
                Ok(Self { input: Input::Pdf(doc), pages: n as u32, next: 0, locked: password.is_some(), any_text: false, any_scan: false })
            }
            Some(_) => Ok(image(image_page(bytes)?)),
            None => Err(InputError::Unsupported),
        }
    }

    /// All the pages of the document.
    pub fn pages(&self) -> u32 {
        self.pages
    }

    pub fn locked(&self) -> bool {
        self.locked
    }

    /// The kind of source, from the pages rendered so far: final after the last page.
    pub fn kind(&self) -> SourceKind {
        match &self.input {
            Input::Image(_) => SourceKind::Image,
            Input::Pdf(_) if self.any_text && !self.any_scan => SourceKind::Text,
            Input::Pdf(_) => SourceKind::Scan,
        }
    }

    /// The next pages within `limit` (at least one while any are left; empty at the end).
    pub fn next_batch(&mut self, limit: BatchLimit) -> Result<Vec<PageData>, InputError> {
        let (mut batch, mut pixels) = (Vec::new(), 0u64);
        while self.next < self.pages && batch.len() < limit.pages && pixels < limit.pixels {
            let p = self.render_next()?;
            pixels += u64::from(p.image.width()) * u64::from(p.image.height());
            batch.push(p);
        }
        Ok(batch)
    }

    fn render_next(&mut self) -> Result<PageData, InputError> {
        let i = self.next;
        let p = match &mut self.input {
            Input::Image(g) => {
                let image = g.take().ok_or_else(|| InputError::Corrupt("page 1: read twice".into()))?;
                PageData { i, dpi: SCAN_DPI, image, chars: vec![] }
            }
            Input::Pdf(doc) => {
                // Not `pages().iter()`: its iterator ends at the first page it cannot load, which
                // would lose that page and all the ones after it without a word.
                let page = doc.pages().get(i as PdfPageIndex).map_err(|e| InputError::Corrupt(format!("page {}: {e:?}", i + 1)))?;
                render_page(&page, i)?
            }
        };
        if matches!(self.input, Input::Pdf(_)) {
            self.any_text |= p.dpi == TEXT_DPI;
            self.any_scan |= p.dpi != TEXT_DPI;
        }
        self.next += 1;
        Ok(p)
    }
}

fn render_page(page: &PdfPage<'_>, i: u32) -> Result<PageData, InputError> {
    let corrupt = |e: PdfiumError| InputError::Corrupt(format!("page {}: {e:?}", i + 1));
    let (wpt, hpt) = (page.width().value, page.height().value);
    let mut chars: Vec<(char, PdfRect)> = Vec::new();
    if let Ok(text) = page.text() {
        for c in text.chars().iter() {
            if let (Some(ch), Ok(r)) = (c.unicode_char(), c.loose_bounds()) {
                chars.push((ch, r));
            }
        }
    }
    let visible = chars.iter().filter(|(c, _)| !c.is_whitespace()).count();
    let is_text = visible >= 20;
    let dpi = if is_text { TEXT_DPI } else { SCAN_DPI };
    let scale = dpi as f32 / 72.0;
    let (wpx, hpx) = ((wpt * scale) as u32, (hpt * scale) as u32);
    if wpx > MAX_SIDE_PX || hpx > MAX_SIDE_PX || wpx == 0 || hpx == 0 {
        return Err(InputError::TooBig);
    }
    let cfg = PdfRenderConfig::new().set_target_width(wpx as i32).set_maximum_height(hpx as i32).render_form_data(true);
    let bmp = page.render_with_config(&cfg).map_err(corrupt)?;
    let image: GrayImage = bmp.as_image().map_err(corrupt)?.to_luma8();
    let sx = image.width() as f32 / wpt;
    let sy = image.height() as f32 / hpt;
    let chars: Vec<TextChar> = if is_text {
        chars
            .into_iter()
            .map(|(ch, r)| {
                let (l, t) = (r.left().value * sx, (hpt - r.top().value) * sy);
                TextChar { ch, bbox: [l, t, (r.right().value - r.left().value) * sx, (r.top().value - r.bottom().value) * sy] }
            })
            .collect()
    } else {
        vec![]
    };
    Ok(PageData { i, dpi, image, chars })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffing() {
        assert_eq!(sniff(b"%PDF-1.7 ..."), Some("pdf"));
        assert_eq!(sniff(&[0x89, b'P', b'N', b'G', 0, 0]), Some("png"));
        assert_eq!(sniff(b"MZ\x90\x00"), None);
    }

    #[test]
    fn image_bomb_is_refused() {
        // A PNG header claiming 100000×100000 pixels.
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
        png.extend_from_slice(&100_000u32.to_be_bytes());
        png.extend_from_slice(&100_000u32.to_be_bytes());
        png.extend_from_slice(&[8, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(matches!(decode_image(&png), Err(InputError::TooBig) | Err(InputError::Corrupt(_))));
    }

    /// A synthetic 300×100 JPEG, dark in its left third, carrying EXIF orientation `tag`.
    fn jpeg_with_orientation(tag: Option<u16>) -> Vec<u8> {
        use image::ImageEncoder;
        let g = image::GrayImage::from_fn(300, 100, |x, _| image::Luma([if x < 100 { 0 } else { 255 }]));
        let mut out = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95);
        if let Some(t) = tag {
            // Little-endian TIFF: one IFD with one SHORT entry, Orientation (0x0112).
            let mut exif = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
            exif.extend_from_slice(&t.to_le_bytes());
            exif.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
            enc.set_exif_metadata(exif).unwrap();
        }
        enc.write_image(g.as_raw(), 300, 100, image::ExtendedColorType::L8).unwrap();
        out
    }

    /// Mean brightness of the image's top, bottom, left and right quarters.
    fn quarters(g: &GrayImage) -> [f64; 4] {
        let (w, h) = g.dimensions();
        let mean = |xs: std::ops::Range<u32>, ys: std::ops::Range<u32>| {
            let n = (xs.len() * ys.len()) as f64;
            ys.flat_map(|y| xs.clone().map(move |x| (x, y))).map(|(x, y)| g.get_pixel(x, y)[0] as f64).sum::<f64>() / n
        };
        [mean(0..w, 0..h / 4), mean(0..w, h - h / 4..h), mean(0..w / 4, 0..h), mean(w - w / 4..w, 0..h)]
    }

    #[test]
    fn exif_orientation_turns_phone_photos_upright() {
        let page = |tag| decode_image(&jpeg_with_orientation(tag)).unwrap().pages.remove(0).image;
        // No tag, or "upright": as stored, wide, dark on the left.
        for tag in [None, Some(1)] {
            let g = page(tag);
            let [_, _, left, right] = quarters(&g);
            assert!(g.width() > g.height() && left < 64.0 && right > 192.0, "{tag:?}: {}x{} {left} {right}", g.width(), g.height());
        }
        // 6: turn 90° clockwise, so the dark left side ends on top.
        let g = page(Some(6));
        let [top, bottom, ..] = quarters(&g);
        assert!(g.height() > g.width() && top < 64.0 && bottom > 192.0, "6: {}x{} {top} {bottom}", g.width(), g.height());
        // 3: turn 180°, dark on the right.
        let g = page(Some(3));
        let [_, _, left, right] = quarters(&g);
        assert!(g.width() > g.height() && left > 192.0 && right < 64.0, "3: {left} {right}");
        // 8: turn 90° counter-clockwise, dark at the bottom.
        let g = page(Some(8));
        let [top, bottom, ..] = quarters(&g);
        assert!(g.height() > g.width() && top > 192.0 && bottom < 64.0, "8: {top} {bottom}");
        // An out-of-range tag is ignored, never an error.
        let g = page(Some(42));
        assert!(g.width() > g.height());
    }

    #[test]
    fn tall_phone_screenshot_stays_within_max_side() {
        // A long scrolling screenshot: narrow enough to be upscaled, tall enough that a full 2x would pass MAX_SIDE_PX.
        let mut png = Vec::new();
        image::GrayImage::new(1080, 7000).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let img = &decode_image(&png).unwrap().pages[0].image;
        assert!(img.width().max(img.height()) <= MAX_SIDE_PX, "{}x{}", img.width(), img.height());
        assert!(img.width() > 1080, "still upscaled");
    }
}
