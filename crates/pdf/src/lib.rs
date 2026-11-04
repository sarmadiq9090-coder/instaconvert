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

/// Decode any supported input. `lib_dir` holds pdfium.dll (next to the exe).
pub fn decode(bytes: &[u8], password: Option<&str>, lib_dir: &Path) -> Result<Decoded, InputError> {
    match sniff(bytes) {
        Some("pdf") => decode_pdf(bytes, password, lib_dir),
        Some(_) => decode_image(bytes),
        None => Err(InputError::Unsupported),
    }
}

pub fn decode_image(bytes: &[u8]) -> Result<Decoded, InputError> {
    let mut r = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().map_err(|e| InputError::Corrupt(e.to_string()))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE_PX);
    limits.max_image_height = Some(MAX_SIDE_PX);
    limits.max_alloc = Some(512 * 1024 * 1024);
    r.limits(limits);
    let img = r.decode().map_err(|e| match e {
        image::ImageError::Limits(_) => InputError::TooBig,
        e => InputError::Corrupt(e.to_string()),
    })?;
    let mut g = img.to_luma8();
    // Phone photos and screenshots are often small: bring them near 300 dpi A4 width.
    if g.width() < 1600 {
        let k = (2480.0 / g.width() as f32).min(2.0);
        if k > 1.05 {
            g = image::imageops::resize(&g, (g.width() as f32 * k) as u32, (g.height() as f32 * k) as u32, image::imageops::FilterType::CatmullRom);
        }
    }
    Ok(Decoded { kind: SourceKind::Image, pages: vec![PageData { i: 0, dpi: SCAN_DPI, image: g, chars: vec![] }], locked: false })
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

pub fn decode_pdf(bytes: &[u8], password: Option<&str>, lib_dir: &Path) -> Result<Decoded, InputError> {
    let pdfium = bind(lib_dir)?;
    let doc = pdfium.load_pdf_from_byte_slice(bytes, password).map_err(|e| match e {
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => InputError::Password,
        e => InputError::Corrupt(format!("{e:?}")),
    })?;
    let locked = password.is_some();
    let n = doc.pages().len() as usize;
    if n > MAX_PAGES {
        return Err(InputError::TooBig);
    }
    let mut pages = Vec::with_capacity(n);
    let mut any_text = false;
    let mut any_scan = false;
    for (i, page) in doc.pages().iter().enumerate() {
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
        let bmp = page.render_with_config(&cfg).map_err(|e| InputError::Corrupt(format!("{e:?}")))?;
        let image: GrayImage = bmp.as_image().map_err(|e| InputError::Corrupt(format!("{e:?}")))?.to_luma8();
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
        any_text |= is_text;
        any_scan |= !is_text;
        pages.push(PageData { i: i as u32, dpi, image, chars });
    }
    let kind = if any_text && !any_scan { SourceKind::Text } else { SourceKind::Scan };
    Ok(Decoded { kind, pages, locked })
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
}
