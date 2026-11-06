//! Template rendering: numeric strings drawn with ab_glyph from fonts on this machine,
//! then degraded (contrast, noise, blur, JPEG) like a scan. Digits need no shaping.

use std::path::PathBuf;

use ab_glyph::{Font, FontVec, PxScale, ScaleFont, point};
use image::{GrayImage, Luma};

use crate::glyphs::Templates;
use crate::{VOC, to_indic};

/// Fonts used for templates when `INSTACONVERT_TEMPLATE_FONTS` is not set: the user's own
/// Windows fonts (dev/ml.md (e)); on other systems the CRNN's training fonts.
/// Held-out gate fonts (DejaVu) are never in this list.
pub fn default_fonts() -> Vec<PathBuf> {
    if cfg!(windows) {
        let dir = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\Windows")).join("Fonts");
        [
            "arial.ttf",
            "arialbd.ttf",
            "tahoma.ttf",
            "tahomabd.ttf",
            "times.ttf",
            "timesbd.ttf",
            "trado.ttf",
            "tradbdo.ttf",
            "simpo.ttf",
            "simpbdo.ttf",
            "segoeui.ttf",
            "segoeuib.ttf",
        ]
        .iter()
        .map(|f| dir.join(f))
        .collect()
    } else {
        let d = PathBuf::from("/usr/share/fonts/truetype");
        [
            "noto/NotoSansArabic-Regular.ttf",
            "noto/NotoSansArabic-Bold.ttf",
            "noto/NotoNaskhArabic-Regular.ttf",
            "noto/NotoNaskhArabic-Bold.ttf",
            "noto/NotoKufiArabic-Regular.ttf",
            "noto/NotoKufiArabic-Bold.ttf",
            "freefont/FreeSerif.ttf",
            "freefont/FreeSerifBold.ttf",
            "freefont/FreeMono.ttf",
            "freefont/FreeMonoBold.ttf",
        ]
        .iter()
        .map(|f| d.join(f))
        .collect()
    }
}

/// Existing template fonts that have Arabic-Indic digits.
pub fn template_fonts() -> Vec<PathBuf> {
    let list: Vec<PathBuf> = match std::env::var_os("INSTACONVERT_TEMPLATE_FONTS") {
        Some(v) => std::env::split_paths(&v).collect(),
        None => default_fonts(),
    };
    list.into_iter().filter(|p| load(p).is_some()).collect()
}

fn load(p: &PathBuf) -> Option<FontVec> {
    let f = FontVec::try_from_vec(std::fs::read(p).ok()?).ok()?;
    (f.glyph_id('\u{0663}').0 != 0).then_some(f)
}

/// splitmix64: deterministic, dependency-free.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03)
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub fn f(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }
    pub fn range(&mut self, lo: i64, hi: i64) -> i64 {
        lo + (self.next_u64() % (hi - lo + 1) as u64) as i64
    }
    pub fn uniform(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f()
    }
    pub fn normal(&mut self) -> f32 {
        let (u, v) = (self.f().max(1e-7), self.f());
        (-2.0 * u.ln()).sqrt() * (std::f32::consts::TAU * v).cos()
    }
}

fn group(v: u64) -> String {
    let s = v.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// A numeric string as found in ledgers (Western labels).
pub fn rand_string(r: &mut Rng) -> String {
    let k = r.f();
    if k < 0.45 {
        let whole = match r.range(0, 2) {
            0 => r.range(1, 999) as u64 * 1000,
            1 => r.range(0, 9_999_999) as u64,
            _ => r.range(0, 99_999_999) as u64,
        };
        let cents = [0, 25, 50, 75, r.range(0, 99)][r.range(0, 4) as usize];
        format!("{}.{cents:02}", group(whole))
    } else if k < 0.8 {
        let y = ["2024".to_string(), "2025".into(), "024".into(), "1446".into(), r.range(1990, 2030).to_string()][r.range(0, 4) as usize].clone();
        format!("{:02}/{:02}/{y}", r.range(1, 31), r.range(1, 12))
    } else if k < 0.9 {
        r.range(1, 999).to_string()
    } else {
        format!("-{}", group(r.range(1, 99_999) as u64))
    }
}

/// Draw `text` (already in the printed script) left-aligned, vertically centred.
pub fn render(font: &FontVec, size: f32, text: &str) -> GrayImage {
    let n = text.chars().count() as f32;
    let (w, h) = ((40.0 + size * 0.8 * n) as u32, (size * 2.2) as u32);
    let mut img = GrayImage::from_pixel(w, h, Luma([255]));
    let sf = font.as_scaled(PxScale::from(size));
    let baseline = h as f32 / 2.0 + (sf.ascent() + sf.descent()) / 2.0;
    let mut x = 20.0;
    for ch in text.chars() {
        let id = font.glyph_id(ch);
        let g = id.with_scale_and_position(PxScale::from(size), point(x, baseline));
        x += sf.h_advance(id);
        if let Some(og) = font.outline_glyph(g) {
            let b = og.px_bounds();
            og.draw(|gx, gy, cov| {
                let (px, py) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
                if px >= 0 && py >= 0 && (px as u32) < w && (py as u32) < h {
                    let p = img.get_pixel_mut(px as u32, py as u32);
                    let v = 255.0 * (1.0 - cov.clamp(0.0, 1.0));
                    p.0[0] = p.0[0].min(v as u8);
                }
            });
        }
    }
    img
}

/// Scan-like degradation (contrast, Gaussian noise, blur, JPEG) as in ccknn.py.
pub fn degrade(img: &GrayImage, r: &mut Rng) -> GrayImage {
    let mut out = img.clone();
    if r.f() < 0.7 {
        let (a, b, sigma) = (r.uniform(0.8, 0.95), r.uniform(5.0, 30.0), r.uniform(0.0, 18.0));
        for p in out.pixels_mut() {
            let v = f32::from(p.0[0]) * a + b + sigma * r.normal();
            p.0[0] = v.clamp(0.0, 255.0) as u8;
        }
    }
    let s = r.uniform(0.0, 1.0);
    if s > 0.2 {
        out = image::imageops::blur(&out, s);
    }
    if r.f() < 0.7 {
        let q = r.range(40, 85) as u8;
        let mut buf = Vec::new();
        let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, q);
        if out.write_with_encoder(enc).is_ok()
            && let Ok(d) = image::load_from_memory_with_format(&buf, image::ImageFormat::Jpeg)
        {
            out = d.to_luma8();
        }
    }
    out
}

impl Templates {
    /// Render `n` random strings over `fonts` (seeded), keep those whose components match
    /// the label one-to-one.
    pub fn build(fonts: &[PathBuf], n: usize, seed: u64) -> Templates {
        let loaded: Vec<FontVec> = fonts.iter().filter_map(load).collect();
        let mut t = Templates::default();
        if loaded.is_empty() {
            return t;
        }
        let one = |i: u64| {
            let mut r = Rng::new(seed.wrapping_mul(1_000_003).wrapping_add(i));
            let s = rand_string(&mut r);
            let f = &loaded[r.range(0, loaded.len() as i64 - 1) as usize];
            let size = r.range(22, 48) as f32;
            let printed: String = s.chars().map(to_indic).collect();
            let img = degrade(&render(f, size, &printed), &mut r);
            debug_assert!(s.chars().all(|ch| VOC.contains(&ch)));
            (ocr_common::Crop { w: img.width(), h: img.height(), px: img.into_raw() }, s)
        };
        // Plain threads, not the rayon pool: this runs once inside a `OnceLock`, called from a job
        // on that pool. Waiting for pool work there, the thread could steal another job that wants
        // this same lock, and hang forever. Each string has its own seed, so the set is the same
        // however many threads run.
        let threads = std::thread::available_parallelism().map_or(4, |t| t.get()).clamp(1, 16) as u64;
        let step = (n as u64).div_ceil(threads).max(1);
        let crops: Vec<(ocr_common::Crop, String)> = std::thread::scope(|scope| {
            let parts: Vec<_> = (0..threads)
                .map(|k| {
                    let one = &one;
                    scope.spawn(move || (k * step..((k + 1) * step).min(n as u64)).map(one).collect::<Vec<_>>())
                })
                .collect();
            parts.into_iter().flat_map(|p| p.join().unwrap_or_default()).collect()
        });
        for (c, s) in &crops {
            t.add_crop(c, s);
        }
        t
    }
}
