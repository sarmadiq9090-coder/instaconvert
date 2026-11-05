//! Both Indic readers on strings rendered in a HELD-OUT font (DejaVu Sans: never in the
//! templates nor in CRNN training). Skips (passes) when the CRNN model is not in the cache.

use engine_indic_digits::{Templates, indic_string, read_crnn, read_knn, render};
use ocr_common::Crop;

fn crop_of(text: &str, size: f32, font: &str) -> Option<Crop> {
    let f = ab_glyph::FontVec::try_from_vec(std::fs::read(font).ok()?).ok()?;
    let img = render::render(&f, size, &indic_string(text));
    // Tight crop with 3 px margin, as the pipeline delivers it.
    let (w, h) = img.dimensions();
    let ink: Vec<(u32, u32)> = img.enumerate_pixels().filter(|p| p.2.0[0] < 128).map(|p| (p.0, p.1)).collect();
    let (x0, x1) = (ink.iter().map(|p| p.0).min()?.saturating_sub(3), (ink.iter().map(|p| p.0).max()? + 4).min(w));
    let (y0, y1) = (ink.iter().map(|p| p.1).min()?.saturating_sub(3), (ink.iter().map(|p| p.1).max()? + 4).min(h));
    let c = image::imageops::crop_imm(&img, x0, y0, x1 - x0, y1 - y0).to_image();
    Some(Crop { w: c.width(), h: c.height(), px: c.into_raw() })
}

/// The held-out font: the Debian/Ubuntu path, or below `INSTACONVERT_FONT_DIR`.
fn held_out() -> String {
    let dir = std::env::var("INSTACONVERT_FONT_DIR").unwrap_or_else(|_| "/usr/share/fonts/truetype".into());
    format!("{}/dejavu/DejaVuSans.ttf", dir.trim_end_matches(['/', '\\']))
}
const SAMPLES: &[&str] = &["1,234.50", "16,035.25", "14/11/2024", "673,000.00", "35.13", "7", "25", "10,146,821.12"];

#[test]
fn knn_reads_held_out_font() {
    let mut fonts = engine_indic_digits::template_fonts();
    let mut font = held_out();
    // Windows builds its templates from the user's own fonts, whose digits differ from
    // DejaVu's: hold out a family of those instead, as a document in Arial would be.
    if cfg!(windows) && std::env::var_os("INSTACONVERT_TEMPLATE_FONTS").is_none() {
        let is_arial = |p: &std::path::PathBuf| p.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("arial") || s.eq_ignore_ascii_case("arialbd"));
        if let Some(a) = fonts.iter().find(|p| p.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("arial"))) {
            font = a.display().to_string();
        }
        fonts.retain(|p| !is_arial(p));
    }
    if fonts.is_empty() || !std::path::Path::new(&font).exists() {
        eprintln!("skip: no fonts");
        return;
    }
    let t = Templates::build(&fonts, 600, 7);
    assert!(t.len() > 1000, "templates: {}", t.len());
    let mut ok = 0;
    for s in SAMPLES {
        let c = crop_of(s, 40.0, &font).unwrap();
        let r = read_knn(&t, &c);
        eprintln!("knn {s} -> {} p={:.2}", r.raw, r.p_min);
        ok += usize::from(r.raw == indic_string(s));
    }
    assert!(ok * 4 >= SAMPLES.len() * 3, "knn {ok}/{}", SAMPLES.len());
}

#[test]
fn crnn_reads_held_out_font() {
    let font = held_out();
    if models::present("indic-crnn").is_none() || ocr_common::runtime().is_err() || !std::path::Path::new(&font).exists() {
        eprintln!("skip: indic-crnn, onnxruntime or the held-out font not here");
        return;
    }
    let mut ok = 0;
    for s in SAMPLES {
        let c = crop_of(s, 40.0, &font).unwrap();
        let r = read_crnn(&c).unwrap();
        eprintln!("crnn {s} -> {} p={:.2}", r.raw, r.p_min);
        ok += usize::from(r.raw == indic_string(s));
    }
    assert!(ok * 4 >= SAMPLES.len() * 3, "crnn {ok}/{}", SAMPLES.len());
}
